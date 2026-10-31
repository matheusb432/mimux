//! What the dashboard shows, decided apart from the window: one row per open session grouped and
//! ordered by what it needs from the user, each with its activity, prompt cache state, and
//! account, and both usage windows of every tracked account.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, SystemTime},
};

use mimux_models::{HostSession, agents::AgentActivityRevision};

use crate::{
    accounts::{self, Account},
    desk::{TrackedUsage, cache},
    panel_window::{style::METER_CELL_COUNT, truncated},
    report::{Activity, CacheTtl, Report, SessionId, WorkKind},
};

const LABEL_LENGTH_MAX: usize = 12;
const TITLE_LENGTH_MAX: usize = 26;
const SESSION_ID_LABEL_LENGTH: usize = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub rows: Vec<SessionRow>,
    /// Every tracked account's usage windows as the usage widget reads them.
    pub usage: TrackedUsage,
    /// Each host the server cannot observe, and why; their sessions are unknown.
    pub unreachable_hosts: Vec<UnreachableHost>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreachableHost {
    pub host: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionRow {
    pub session_id: SessionId,
    /// The multiplexer session its Open key shows in mimux-gui.
    pub session: HostSession,
    pub label: String,
    pub title: Option<String>,
    pub activity: RowActivity,
    pub cache: CacheState,
    /// The session's account, named while Clawd tracks several or the session is on another.
    pub account: Option<String>,
    pub group: SessionGroup,
}

/// What a session needs from the user: the dashboard's groups, in the order it shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SessionGroup {
    Asking,
    /// Done since the user last looked, as Clawd's badge counted it.
    Done,
    /// Idle with a prompt cache about to go cold.
    Cooling,
    /// Working, thinking, answering, or idle without a cache about to cool.
    Rest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowActivity {
    /// Waiting on the user; `answer` names the question when the desk can answer it.
    Asking {
        answer: Option<AgentActivityRevision>,
    },
    Thinking,
    Answering,
    Working,
    /// Idle since a turn that ended while the user looked away; Clawd counted it on his badge.
    Done,
    Idle,
}

impl RowActivity {
    fn from_report_activity(
        activity: Activity,
        answer: Option<AgentActivityRevision>,
        is_done: bool,
    ) -> Self {
        match (activity, answer) {
            (_, Some(revision)) => Self::Asking {
                answer: Some(revision),
            },
            (
                Activity::Working {
                    work: WorkKind::Asking,
                },
                None,
            ) => Self::Asking { answer: None },
            (Activity::Thinking, None) => Self::Thinking,
            (Activity::Answering, None) => Self::Answering,
            (Activity::Working { .. }, None) => Self::Working,
            (Activity::Idle, None) if is_done => Self::Done,
            (Activity::Idle, None) => Self::Idle,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Asking { .. } => "asking",
            Self::Thinking => "thinking",
            Self::Answering => "answering",
            Self::Working => "working",
            Self::Done => "done",
            Self::Idle => "idle",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CacheState {
    Cold,
    Warm {
        /// How much of the cache's lifetime is left, in meter cells.
        cells_filled: u8,
        remaining: String,
        /// The cache goes cold within ten minutes while the session idles; Clawd warns about it.
        is_cooling: bool,
    },
}

impl CacheState {
    fn from_report(report: &Report, now: SystemTime) -> Self {
        let Some(prompt_cache) = report.cache else {
            return Self::Cold;
        };
        match prompt_cache.expires_at.duration_since(now) {
            Ok(time_left) if !time_left.is_zero() => Self::Warm {
                cells_filled: lifetime_cells(time_left, prompt_cache.ttl),
                remaining: countdown(time_left),
                is_cooling: cache::is_cooling(report, now),
            },
            Ok(_) | Err(_) => Self::Cold,
        }
    }
}

fn ttl_duration(ttl: CacheTtl) -> Duration {
    match ttl {
        CacheTtl::FiveMinutes => Duration::from_mins(5),
        CacheTtl::OneHour => Duration::from_hours(1),
    }
}

/// The share of the cache's lifetime left, rounded up so a warm cache always shows a cell.
fn lifetime_cells(time_left: Duration, ttl: CacheTtl) -> u8 {
    let ttl_ms = ttl_duration(ttl).as_millis();
    let cells = (time_left.as_millis() * u128::from(METER_CELL_COUNT)).div_ceil(ttl_ms);
    u8::try_from(cells.clamp(1, u128::from(METER_CELL_COUNT))).unwrap_or(METER_CELL_COUNT)
}

/// A short countdown in whole minutes rounded up: `8m`, `3h 53m`, `1d 6h`.
fn countdown(time_left: Duration) -> String {
    let minutes = time_left.as_secs().max(1).div_ceil(60);
    if minutes >= 24 * 60 {
        format!("{}d {}h", minutes / (24 * 60), minutes / 60 % 24)
    } else if minutes >= 60 {
        format!("{}h {}m", minutes / 60, minutes % 60)
    } else {
        format!("{minutes}m")
    }
}

/// Asking first, then done, then cooling caches by soonest expiry, then the rest by label.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum RowRank {
    Asking,
    Done,
    Cooling { expires_at: SystemTime },
    Rest,
}

impl RowRank {
    fn group(&self) -> SessionGroup {
        match self {
            Self::Asking => SessionGroup::Asking,
            Self::Done => SessionGroup::Done,
            Self::Cooling { .. } => SessionGroup::Cooling,
            Self::Rest => SessionGroup::Rest,
        }
    }
}

impl Board {
    /// Sessions that report no home are on the default home under `home_directory`.
    pub fn new(
        reports: &BTreeMap<SessionId, Report>,
        done_session_ids: &BTreeSet<SessionId>,
        usage: TrackedUsage,
        home_directory: Option<&Path>,
        now: SystemTime,
    ) -> Self {
        let tracked: Vec<Account> = usage
            .accounts()
            .iter()
            .map(|account| account.account.clone())
            .collect();
        let mut ranked: Vec<(RowRank, SessionRow)> = reports
            .iter()
            .map(|(session_id, report)| {
                let is_done = done_session_ids.contains(session_id);
                let mut row = session_row(session_id, report, is_done, now);
                row.account = accounts::session_account_name(
                    &tracked,
                    report.harness,
                    report.claude_home.as_ref(),
                    home_directory,
                );
                let cooling_expiry = report
                    .cache
                    .filter(|_| cache::is_cooling(report, now))
                    .map(|prompt_cache| prompt_cache.expires_at);
                let rank = match (&row.activity, cooling_expiry) {
                    (RowActivity::Asking { .. }, _) => RowRank::Asking,
                    (RowActivity::Done, _) => RowRank::Done,
                    (_, Some(expires_at)) => RowRank::Cooling { expires_at },
                    (_, None) => RowRank::Rest,
                };
                row.group = rank.group();
                (rank, row)
            })
            .collect();
        ranked.sort_by(|(rank, row), (other_rank, other_row)| {
            rank.cmp(other_rank)
                .then_with(|| row.label.cmp(&other_row.label))
                .then_with(|| row.title.cmp(&other_row.title))
                .then_with(|| row.session_id.cmp(&other_row.session_id))
        });
        Self {
            unreachable_hosts: Vec::new(),
            rows: ranked.into_iter().map(|(_, row)| row).collect(),
            usage,
        }
    }

    /// The rows of each group that has any, in the order the dashboard shows them.
    pub fn groups(&self) -> impl Iterator<Item = (SessionGroup, &[SessionRow])> {
        self.rows
            .chunk_by(|row, next| row.group == next.group)
            .filter_map(|rows| Some((rows.first()?.group, rows)))
    }
}

fn session_row(
    session_id: &SessionId,
    report: &Report,
    is_done: bool,
    now: SystemTime,
) -> SessionRow {
    let label = Some(report.session_label.as_str())
        .filter(|label| !label.trim().is_empty())
        .or_else(|| {
            report
                .question
                .as_ref()
                .map(|question| question.session_label.as_str())
        })
        .filter(|label| !label.trim().is_empty())
        .map_or_else(
            || {
                session_id
                    .as_str()
                    .chars()
                    .take(SESSION_ID_LABEL_LENGTH)
                    .collect()
            },
            |label| truncated(label.trim(), LABEL_LENGTH_MAX),
        );
    let title = report
        .session_title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .map(|title| truncated(title, TITLE_LENGTH_MAX));
    let answer = report.question.as_ref().map(|question| question.revision);
    SessionRow {
        session_id: session_id.clone(),
        session: report.session.clone(),
        label,
        title,
        activity: RowActivity::from_report_activity(report.activity_shown(), answer, is_done),
        cache: CacheState::from_report(report, now),
        account: None,
        group: SessionGroup::Rest,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW_MS: u64 = 1_792_000_000_000;
    const MINUTE_MS: u64 = 60_000;
    const MINUTE: Duration = Duration::from_secs(60);

    fn now() -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_millis(NOW_MS)
    }

    fn report(mut json: serde_json::Value) -> Report {
        json["promptSerial"] = 1.into();
        json["endedTurn"] = serde_json::Value::Null;
        crate::report::test_report(&json)
    }

    fn idle(label: &str, cache: Option<(&str, u64)>) -> Report {
        report(serde_json::json!({
            "activity": {"kind": "idle"},
            "sessionLabel": label,
            "cache": cache.map(|(ttl, minutes)| serde_json::json!({
                "ttl": ttl,
                "expiresAtMs": NOW_MS + minutes * MINUTE_MS,
                "contextTokens": 150_000,
            })),
        }))
    }

    fn asking(label: &str, revision: u64) -> Report {
        report(serde_json::json!({
            "activity": {"kind": "working", "work": "asking"},
            "sessionLabel": label,
            "question": {
                "revision": revision,
                "sessionLabel": label,
                "questions": [{
                    "question": "Which soil?",
                    "header": "Soil",
                    "multiSelect": false,
                    "options": [{"label": "Loam"}, {"label": "Clay"}],
                }],
            },
        }))
    }

    fn board(reports: impl IntoIterator<Item = (&'static str, Report)>) -> Board {
        board_with_done(reports, [])
    }

    fn board_with_done<const N: usize>(
        reports: impl IntoIterator<Item = (&'static str, Report)>,
        done_stems: [&str; N],
    ) -> Board {
        let reports = reports
            .into_iter()
            .map(|(stem, report)| (SessionId::parse(stem).unwrap(), report))
            .collect();
        let done_session_ids = done_stems
            .into_iter()
            .map(|stem| SessionId::parse(stem).unwrap())
            .collect();
        Board::new(
            &reports,
            &done_session_ids,
            TrackedUsage::Unavailable("Loading usage"),
            None,
            now(),
        )
    }

    fn labels(board: &Board) -> Vec<&str> {
        board.rows.iter().map(|row| row.label.as_str()).collect()
    }

    #[test]
    fn asking_comes_first_then_cooling_by_expiry_then_labels() {
        let board = board([
            ("s1", idle("harbor", Some(("1h", 52)))),
            ("s2", idle("nova", Some(("1h", 9)))),
            ("s3", asking("orchard", 1)),
            ("s4", idle("atlas", None)),
            ("s5", idle("garden", Some(("1h", 3)))),
        ]);

        assert_eq!(
            labels(&board),
            ["orchard", "garden", "nova", "atlas", "harbor"]
        );
    }

    #[test]
    fn rows_fall_into_groups_by_what_they_need_and_empty_groups_are_left_out() {
        let board = board([
            ("orchard", idle("orchard", Some(("1h", 5)))),
            ("lab", idle("lab", None)),
            ("garden", asking("garden", 1)),
        ]);
        let groups: Vec<(SessionGroup, Vec<&str>)> = board
            .groups()
            .map(|(group, rows)| (group, rows.iter().map(|row| row.label.as_str()).collect()))
            .collect();

        assert_eq!(
            groups,
            [
                (SessionGroup::Asking, vec!["garden"]),
                (SessionGroup::Cooling, vec!["orchard"]),
                (SessionGroup::Rest, vec!["lab"]),
            ]
        );
    }

    #[test]
    fn done_sessions_follow_asking_ones_until_they_start_another_turn() {
        let thinking = report(serde_json::json!({
            "activity": {"kind": "thinking"},
            "sessionLabel": "atlas",
        }));
        let board = board_with_done(
            [
                ("s1", idle("harbor", None)),
                ("s2", idle("nova", Some(("1h", 9)))),
                ("s3", asking("orchard", 1)),
                ("s4", idle("garden", None)),
                ("s5", thinking),
            ],
            ["s4", "s5"],
        );

        assert_eq!(
            labels(&board),
            ["orchard", "garden", "nova", "atlas", "harbor"]
        );
        let activities: Vec<_> = board.rows.iter().map(|row| row.activity.label()).collect();
        assert_eq!(activities, ["asking", "done", "idle", "thinking", "idle"]);
    }

    #[test]
    fn a_session_idle_while_its_agents_work_is_working() {
        let mut delegating = idle("nova", None);
        delegating.live_agent_count = 2;
        let board = board([("s1", delegating)]);

        assert_eq!(board.rows[0].activity, RowActivity::Working);
    }

    #[test]
    fn an_answerable_question_names_its_revision() {
        let board = board([("s1", asking("orchard", 1))]);

        assert_eq!(
            board.rows[0].activity,
            RowActivity::Asking {
                answer: Some(AgentActivityRevision::new(1))
            }
        );
    }

    #[test]
    fn an_hour_cache_idling_within_ten_minutes_is_cooling() {
        let board = board([("s1", idle("orchard", Some(("1h", 8))))]);

        assert_eq!(
            board.rows[0].cache,
            CacheState::Warm {
                cells_filled: 2,
                remaining: "8m".to_owned(),
                is_cooling: true,
            }
        );
    }

    #[test]
    fn a_five_minute_cache_never_cools_and_a_working_session_never_warns() {
        let working = report(serde_json::json!({
            "activity": {"kind": "working", "work": "typing"},
            "sessionLabel": "harbor",
            "cache": {"ttl": "1h", "expiresAtMs": NOW_MS + 5 * MINUTE_MS},
        }));
        let board = board([("s1", idle("nova", Some(("5m", 4)))), ("s2", working)]);

        for row in &board.rows {
            assert!(
                matches!(
                    row.cache,
                    CacheState::Warm {
                        is_cooling: false,
                        ..
                    }
                ),
                "{}",
                row.label
            );
        }
    }

    #[test]
    fn an_expired_or_missing_cache_is_cold() {
        let board = board([
            ("s1", idle("nova", Some(("1h", 0)))),
            ("s2", idle("orchard", None)),
        ]);

        assert!(board.rows.iter().all(|row| row.cache == CacheState::Cold));
    }

    #[test]
    fn a_warm_cache_always_shows_at_least_one_cell() {
        assert_eq!(
            lifetime_cells(Duration::from_millis(1), CacheTtl::OneHour),
            1
        );
        assert_eq!(lifetime_cells(52 * MINUTE, CacheTtl::OneHour), 9);
        assert_eq!(lifetime_cells(60 * MINUTE, CacheTtl::OneHour), 10);
        assert_eq!(
            lifetime_cells(150 * Duration::from_secs(1), CacheTtl::FiveMinutes),
            5
        );
    }

    #[test]
    fn countdowns_round_up_to_whole_minutes() {
        assert_eq!(countdown(Duration::from_millis(1)), "1m");
        assert_eq!(countdown(8 * MINUTE), "8m");
        assert_eq!(countdown(8 * MINUTE + Duration::from_secs(1)), "9m");
        assert_eq!(countdown((3 * 60 + 53) * MINUTE), "3h 53m");
        assert_eq!(countdown(30 * 60 * MINUTE), "1d 6h");
    }

    #[test]
    fn long_labels_and_titles_are_cut_with_an_ellipsis() {
        let mut long = idle("desk-chrome-and-cache", None);
        long.session_title = Some("Desktop Pet Question Feasibility".to_owned());
        let board = board([("s1", long)]);

        assert_eq!(board.rows[0].label, "desk-chrome…");
        assert_eq!(
            board.rows[0].title.as_deref(),
            Some("Desktop Pet Question Feas…")
        );
    }

    #[test]
    fn each_row_names_its_account_while_several_are_tracked() {
        use crate::{
            accounts::{AccountName, ClaudeHome},
            desk::{AccountUsage, UsageView},
        };
        let home = |path: &str| ClaudeHome::try_new(String::from(path)).unwrap();
        let tracked = |name: &str, path: &str| AccountUsage {
            account: Account {
                name: AccountName::parse(name).unwrap(),
                home: home(path),
                harness: mimux_models::agents::AgentHarness::ClaudeCode,
            },
            view: UsageView::Unavailable("Loading usage"),
        };
        let on = |label: &str, path: Option<&str>| Report {
            claude_home: path.map(home),
            ..idle(label, None)
        };
        let reports = [
            ("s1", on("atlas", None)),
            ("s2", on("harbor", Some("/home/ana/.claude-alt"))),
            ("s3", on("nova", Some("/home/ana/.claude-wrk"))),
        ]
        .into_iter()
        .map(|(stem, report)| (SessionId::parse(stem).unwrap(), report))
        .collect();
        let usage = TrackedUsage::Accounts(vec![
            tracked("main", "/home/ana/.claude"),
            tracked("alt", "/home/ana/.claude-alt"),
        ]);

        let board = Board::new(
            &reports,
            &BTreeSet::new(),
            usage,
            Some(Path::new("/home/ana")),
            now(),
        );

        let accounts: Vec<Option<&str>> = board
            .rows
            .iter()
            .map(|row| row.account.as_deref())
            .collect();
        assert_eq!(accounts, [Some("main"), Some("alt"), Some("claude-wrk")]);
    }

    #[test]
    fn a_report_without_a_label_falls_back_to_its_question_then_its_id() {
        let mut unlabelled_asking = asking("orchard", 1);
        unlabelled_asking.session_label = String::new();
        let unlabelled = idle("", None);
        let board = board([("s1", unlabelled_asking), ("3f9c2a1e-7b4d", unlabelled)]);

        assert_eq!(labels(&board), ["orchard", "3f9c2a1e"]);
    }
}
