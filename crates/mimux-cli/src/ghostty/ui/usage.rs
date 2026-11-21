//! The Usage section: which windows mimux-gui's Agents sidebar shows for each account, and whether
//! the pet's usage widget and the sidebar show each tracked Claude or Codex account, saved through
//! [the shared usage display file](mimux_client::local_server::usage_display) whether or not the
//! pet runs.

use std::time::Duration;

use mimux_client::{
    local_server::{
        pet_state::PetStateDirectory,
        usage_display::{self, SaveUsageWidgetError},
    },
    streaming::{ClientStream, StreamConnection},
};
use mimux_models::{
    agents::AgentHarness,
    claude_usage::{ClaudeAccountName, ClaudeUsage, ClaudeUsageSnapshot},
    connections::ConfiguredServerPort,
};
use mimux_wire::{
    pb,
    usage_display::{
        AccountVisibility, SidebarAgentRows, SidebarSubagentMark, SidebarUsageWindows,
        UsageDisplayChoices,
    },
};
use tokio::sync::watch;
use tonic::Request;

/// How long the feed waits before reaching for the server again after losing it.
const RECONNECT_DELAY: Duration = Duration::from_secs(5);

/// What the server's usage stream last told the picker.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum UsageFeed {
    Connecting,
    Following(ClaudeUsageSnapshot),
    /// Why the stream is unavailable; the feed reconnects on its own.
    Lost(String),
}

/// Follows the server's usage on a task of its own, reconnecting after a loss, until the
/// receiver is dropped.
fn follow(port: ConfiguredServerPort) -> watch::Receiver<UsageFeed> {
    let (sender, receiver) = watch::channel(UsageFeed::Connecting);
    tokio::spawn(async move {
        loop {
            let lost = tokio::select! {
                lost = stream_usage(port, &sender) => lost,
                () = sender.closed() => return,
            };
            sender.send_replace(UsageFeed::Lost(format!("{lost:#}")));
            tokio::select! {
                () = tokio::time::sleep(RECONNECT_DELAY) => {}
                () = sender.closed() => return,
            }
        }
    });
    receiver
}

/// The usage stream the picker opens once its Usage section first shows, then follows while it
/// runs.
#[derive(Default)]
pub(super) struct UsageFeedReceiver(Option<watch::Receiver<UsageFeed>>);

impl UsageFeedReceiver {
    pub(super) fn open_once(&mut self, is_usage_shown: bool, port: ConfiguredServerPort) {
        if self.0.is_none() && is_usage_shown {
            self.0 = Some(follow(port));
        }
    }

    /// The feed's next change; pending while the stream is not open.
    pub(super) async fn next(&mut self) -> UsageFeed {
        let Some(receiver) = &mut self.0 else {
            return std::future::pending().await;
        };
        if receiver.changed().await.is_err() {
            return std::future::pending().await;
        }
        receiver.borrow_and_update().clone()
    }
}

/// Sends each usage snapshot until the stream ends, and returns why it did.
async fn stream_usage(
    port: ConfiguredServerPort,
    sender: &watch::Sender<UsageFeed>,
) -> anyhow::Error {
    let (connection, mut stream) = match open_usage_stream(port).await {
        Ok(opened) => opened,
        Err(error) => return error,
    };
    let lost = loop {
        let snapshot = match stream.message::<pb::WatchUsageResponse>().await {
            Ok(Some(message)) => ClaudeUsageSnapshot::try_from(message),
            Ok(None) => break anyhow::anyhow!("the server stopped streaming usage"),
            Err(error) => break anyhow::Error::from(error).context("the usage stream failed"),
        };
        match snapshot {
            Ok(snapshot) => {
                sender.send_replace(UsageFeed::Following(snapshot));
            }
            Err(error) => {
                break anyhow::Error::from(error).context("the server sent unreadable usage");
            }
        }
    };
    connection.close().await;
    lost
}

async fn open_usage_stream(
    port: ConfiguredServerPort,
) -> anyhow::Result<(StreamConnection, ClientStream)> {
    let client = crate::rpc::connect(port).await?;
    let bootstrap = client
        .connections()
        .open_stream_connection(Request::new(pb::OpenStreamConnectionRequest {}))
        .await
        .map_err(|status| crate::rpc::error(&status))?
        .into_inner();
    let connection = StreamConnection::connect(bootstrap, &format!("http://127.0.0.1:{port}"))
        .await
        .map_err(|error| anyhow::Error::from(error).context("could not reach the server"))?;
    let stream = connection
        .open(pb::stream_open::Request::Usage(pb::WatchUsageRequest {}))
        .await
        .map_err(|error| anyhow::Error::from(error).context("could not follow usage"))?;
    Ok((connection, stream))
}

/// Whether an account has the current sample that Only when current asks for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SampleState {
    Current,
    Pending,
    Unavailable,
}

impl SampleState {
    fn of(usage: &ClaudeUsage) -> Self {
        match usage {
            ClaudeUsage::Sampled { .. } => Self::Current,
            ClaudeUsage::Pending => Self::Pending,
            ClaudeUsage::Unavailable(_) => Self::Unavailable,
        }
    }

    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Pending => "waiting for a sample",
            Self::Unavailable => "no current sample",
        }
    }
}

/// One row of the section: the sidebar's agent rows and subagent mark first, then, once accounts
/// are tracked, the sidebar's usage windows and each account.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum UsageRow {
    AgentRows(SidebarAgentRows),
    SubagentMark(SidebarSubagentMark),
    SidebarWindows(SidebarUsageWindows),
    Account(UsageAccountRow),
}

/// One tracked account as the section lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct UsageAccountRow {
    pub(super) name: ClaudeAccountName,
    pub(super) harness: AgentHarness,
    pub(super) visibility: AccountVisibility,
    pub(super) sample: SampleState,
}

impl UsageAccountRow {
    /// Whether the widget and the sidebar draw the account now.
    pub(super) const fn is_shown(&self) -> bool {
        self.visibility
            .allows(matches!(self.sample, SampleState::Current))
    }
}

/// The section's state: the latest usage the server streamed and the saved choices.
#[derive(Debug)]
pub(super) struct UsageSection {
    /// Where the choices are saved, if the environment names a state directory.
    state: Option<PetStateDirectory>,
    /// The last snapshot, kept while the stream reconnects.
    snapshot: Option<ClaudeUsageSnapshot>,
    /// Why the stream is unavailable, while it is.
    lost: Option<String>,
    choices: UsageDisplayChoices,
}

impl UsageSection {
    pub(super) fn new(state: Option<PetStateDirectory>) -> Self {
        Self {
            choices: state.as_ref().map_or_default(usage_display::read_choices),
            state,
            snapshot: None,
            lost: None,
        }
    }

    /// Takes up what the feed says now; true when the section changed.
    pub(super) fn follow(&mut self, feed: UsageFeed) -> bool {
        match feed {
            UsageFeed::Connecting => false,
            UsageFeed::Following(snapshot) => {
                let changed = self.snapshot.as_ref() != Some(&snapshot) || self.lost.is_some();
                self.snapshot = Some(snapshot);
                self.lost = None;
                changed
            }
            UsageFeed::Lost(reason) => {
                let changed = self.lost.as_ref() != Some(&reason);
                self.lost = Some(reason);
                changed
            }
        }
    }

    /// Takes up choices the pet or another picker saved; true when they changed.
    pub(super) fn follow_saved(&mut self) -> bool {
        let Some(state) = &self.state else {
            return false;
        };
        let choices = usage_display::read_choices(state);
        let changed = choices != self.choices;
        self.choices = choices;
        changed
    }

    pub(super) const fn has_snapshot(&self) -> bool {
        self.snapshot.is_some()
    }

    pub(super) fn lost(&self) -> Option<&str> {
        self.lost.as_deref()
    }

    /// Whether the server tracks any account, whose rows follow the agent rows'.
    pub(super) fn has_accounts(&self) -> bool {
        self.snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.accounts.is_empty())
    }

    /// The agent rows' and subagent mark's rows, then the sidebar's usage row and each account's
    /// once any account is tracked.
    pub(super) fn rows(&self) -> Vec<UsageRow> {
        let agent_rows = UsageRow::AgentRows(self.choices.agent_rows);
        let subagent_mark = UsageRow::SubagentMark(self.choices.subagent_mark);
        let accounts = self
            .snapshot
            .as_ref()
            .map_or(&[][..], |snapshot| &snapshot.accounts[..]);
        if accounts.is_empty() {
            return vec![agent_rows, subagent_mark];
        }
        let sidebar = UsageRow::SidebarWindows(self.choices.sidebar_windows);
        let accounts = accounts.iter().map(|account| {
            UsageRow::Account(UsageAccountRow {
                name: account.account.name.clone(),
                harness: account.account.harness,
                visibility: self
                    .choices
                    .accounts_shown
                    .visibility(&account.account.name),
                sample: SampleState::of(&account.usage),
            })
        });
        [agent_rows, subagent_mark, sidebar]
            .into_iter()
            .chain(accounts)
            .collect()
    }

    pub(super) fn row_count(&self) -> usize {
        match self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.accounts.len())
        {
            None | Some(0) => 2,
            Some(account_count) => account_count + 3,
        }
    }

    /// Saves the row's next or previous choice beside every other saved field, and takes up every
    /// choice saved now. Without such a row, nothing is saved.
    pub(super) fn cycle(&mut self, row: usize, forward: bool) -> Result<(), SaveUsageWidgetError> {
        let Some(row) = self.rows().into_iter().nth(row) else {
            return Ok(());
        };
        let state = self
            .state
            .as_ref()
            .ok_or(SaveUsageWidgetError::StateHomeUnknown)?;
        match row {
            UsageRow::AgentRows(current) => {
                let next = cycled(&SidebarAgentRows::ALL, current, forward);
                self.choices = usage_display::save_agent_rows_in(state, next)?;
            }
            UsageRow::SubagentMark(current) => {
                let next = cycled(&SidebarSubagentMark::ALL, current, forward);
                self.choices = usage_display::save_subagent_mark_in(state, next)?;
            }
            UsageRow::SidebarWindows(current) => {
                let next = cycled(&SidebarUsageWindows::ALL, current, forward);
                self.choices = usage_display::save_sidebar_windows_in(state, next)?;
            }
            UsageRow::Account(account) => {
                let next = cycled(&AccountVisibility::ALL, account.visibility, forward);
                self.choices.accounts_shown =
                    usage_display::save_account_visibility_in(state, account.name, next)?;
            }
        }
        Ok(())
    }
}

/// The choice after `current` in `all`, or before it, wrapping around.
fn cycled<T: Copy + PartialEq>(all: &[T], current: T, forward: bool) -> T {
    let position = all
        .iter()
        .position(|choice| *choice == current)
        .unwrap_or_default();
    let count = all.len();
    let next = if forward {
        (position + 1) % count
    } else {
        (position + count - 1) % count
    };
    all[next]
}

#[cfg(test)]
pub(super) mod tests {
    use mimux_models::{
        agents::{AgentTime, ClaudeHome},
        claude_usage::{ClaudeAccount, ClaudeAccountUsage, UsageUnavailableReason, UsageWindows},
    };
    use mimux_wire::usage_display::{
        AccountVisibility::{Hide, OnlyWhenCurrent, Show},
        SidebarAgentRows::{Compact, Detailed},
        SidebarSubagentMark::{Orbit, Trail},
        SidebarUsageWindows::{Fuller, WeekWithFiveHour},
    };

    use super::*;

    fn name(text: &str) -> ClaudeAccountName {
        ClaudeAccountName::try_new(text.to_owned()).unwrap()
    }

    fn account_rows(section: &UsageSection) -> Vec<UsageAccountRow> {
        section
            .rows()
            .into_iter()
            .filter_map(|row| match row {
                UsageRow::Account(account) => Some(account),
                UsageRow::AgentRows(_)
                | UsageRow::SubagentMark(_)
                | UsageRow::SidebarWindows(_) => None,
            })
            .collect()
    }

    pub(in super::super) fn snapshot(
        accounts: &[(&str, AgentHarness, ClaudeUsage)],
    ) -> ClaudeUsageSnapshot {
        ClaudeUsageSnapshot {
            accounts: accounts
                .iter()
                .map(|(text, harness, usage)| ClaudeAccountUsage {
                    account: ClaudeAccount {
                        name: name(text),
                        home: ClaudeHome::try_new(format!("/test/{text}")).unwrap(),
                        harness: *harness,
                    },
                    usage: usage.clone(),
                })
                .collect(),
        }
    }

    pub(in super::super) fn sampled() -> ClaudeUsage {
        ClaudeUsage::Sampled {
            windows: UsageWindows::default(),
            sampled_at: AgentTime::from_unix_micros(0),
        }
    }

    /// A section saving in its own state home, as no test may touch the user's.
    pub(in super::super) fn section_in(
        home: &tempfile::TempDir,
    ) -> (PetStateDirectory, UsageSection) {
        let state = PetStateDirectory::in_state_home(home.path().to_owned());
        (state.clone(), UsageSection::new(Some(state)))
    }

    #[test]
    fn rows_follow_the_snapshot_and_show_only_current_accounts_where_asked() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let (state, _) = section_in(&home);
        for (text, visibility) in [
            ("work", OnlyWhenCurrent),
            ("codex", OnlyWhenCurrent),
            ("gone", Hide),
        ] {
            usage_display::save_account_visibility_in(&state, name(text), visibility)?;
        }
        let (_, mut section) = section_in(&home);
        assert_eq!(section.row_count(), 2);
        assert!(section.follow(UsageFeed::Following(snapshot(&[
            ("main", AgentHarness::ClaudeCode, sampled()),
            (
                "work",
                AgentHarness::ClaudeCode,
                ClaudeUsage::Unavailable(UsageUnavailableReason::Offline)
            ),
            ("codex", AgentHarness::Codex, sampled()),
            ("new", AgentHarness::ClaudeCode, ClaudeUsage::Pending),
        ]))));

        let rows = account_rows(&section);

        assert_eq!(section.rows()[0], UsageRow::AgentRows(Detailed));
        assert_eq!(section.rows()[1], UsageRow::SubagentMark(Orbit));
        assert_eq!(section.rows()[2], UsageRow::SidebarWindows(Fuller));
        let listed: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    row.name.to_string(),
                    row.visibility,
                    row.sample,
                    row.is_shown(),
                )
            })
            .collect();
        assert_eq!(
            listed,
            [
                ("main".to_owned(), Show, SampleState::Current, true),
                (
                    "work".to_owned(),
                    OnlyWhenCurrent,
                    SampleState::Unavailable,
                    false
                ),
                (
                    "codex".to_owned(),
                    OnlyWhenCurrent,
                    SampleState::Current,
                    true
                ),
                ("new".to_owned(), Show, SampleState::Pending, true),
            ]
        );
        assert_eq!(rows[2].harness, AgentHarness::Codex);
        Ok(())
    }

    #[test]
    fn a_lost_stream_keeps_the_last_accounts_until_it_returns() {
        let mut section = UsageSection::new(None);
        assert!(!section.follow(UsageFeed::Connecting));
        assert!(!section.has_snapshot());
        section.follow(UsageFeed::Following(snapshot(&[(
            "main",
            AgentHarness::ClaudeCode,
            sampled(),
        )])));
        assert!(section.follow(UsageFeed::Lost("the server stopped".to_owned())));
        assert_eq!(section.row_count(), 4);
        assert_eq!(section.lost(), Some("the server stopped"));
        assert!(!section.follow(UsageFeed::Lost("the server stopped".to_owned())));
        section.follow(UsageFeed::Following(ClaudeUsageSnapshot::default()));
        assert_eq!((section.row_count(), section.lost()), (2, None));
    }

    #[test]
    fn cycling_a_lone_account_saves_each_choice_and_keeps_absent_accounts() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let (state, mut section) = section_in(&home);
        usage_display::save_account_visibility_in(&state, name("absent"), Hide)?;
        section.follow_saved();
        section.follow(UsageFeed::Following(snapshot(&[(
            "main",
            AgentHarness::ClaudeCode,
            sampled(),
        )])));
        let mut saved = Vec::new();
        for forward in [true, true, true, false] {
            section.cycle(3, forward)?;
            saved.push(usage_display::read_accounts_shown(&state).visibility(&name("main")));
        }

        assert_eq!(saved, [Hide, OnlyWhenCurrent, Show, OnlyWhenCurrent]);
        assert_eq!(account_rows(&section)[0].visibility, OnlyWhenCurrent);
        let saved = usage_display::read_accounts_shown(&state);
        assert_eq!(saved.visibility(&name("absent")), Hide);
        assert!(
            section.cycle(5, true).is_ok(),
            "a missing row saves nothing"
        );
        assert_eq!(usage_display::read_accounts_shown(&state), saved);
        Ok(())
    }

    #[test]
    fn choices_another_surface_saves_reach_the_section() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let (state, mut section) = section_in(&home);
        section.follow(UsageFeed::Following(snapshot(&[(
            "main",
            AgentHarness::ClaudeCode,
            sampled(),
        )])));
        assert!(!section.follow_saved());

        usage_display::save_account_visibility_in(&state, name("main"), Hide)?;

        assert!(section.follow_saved());
        assert_eq!(account_rows(&section)[0].visibility, Hide);
        assert!(!account_rows(&section)[0].is_shown());
        Ok(())
    }

    #[test]
    fn without_a_state_directory_a_choice_fails_and_stays_as_shown() {
        let mut section = UsageSection::new(None);
        section.follow(UsageFeed::Following(snapshot(&[(
            "main",
            AgentHarness::ClaudeCode,
            sampled(),
        )])));
        for row in [0, 1, 2, 3] {
            assert!(matches!(
                section.cycle(row, true),
                Err(SaveUsageWidgetError::StateHomeUnknown)
            ));
        }
        assert_eq!(section.rows()[0], UsageRow::AgentRows(Detailed));
        assert_eq!(section.rows()[1], UsageRow::SubagentMark(Orbit));
        assert_eq!(section.rows()[2], UsageRow::SidebarWindows(Fuller));
        assert_eq!(account_rows(&section)[0].visibility, Show);
    }

    #[test]
    fn the_sidebar_row_saves_each_choice_and_keeps_account_choices() -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let (state, mut section) = section_in(&home);
        usage_display::save_account_visibility_in(&state, name("main"), Hide)?;
        section.follow_saved();
        section.follow(UsageFeed::Following(snapshot(&[(
            "main",
            AgentHarness::ClaudeCode,
            sampled(),
        )])));
        let mut saved = Vec::new();
        for forward in [true, true, false] {
            section.cycle(2, forward)?;
            saved.push(usage_display::read_choices(&state).sidebar_windows);
        }

        assert_eq!(saved, [WeekWithFiveHour, Fuller, WeekWithFiveHour]);
        assert_eq!(
            section.rows()[2],
            UsageRow::SidebarWindows(WeekWithFiveHour)
        );
        assert_eq!(account_rows(&section)[0].visibility, Hide);
        Ok(())
    }

    #[test]
    fn the_agent_rows_and_subagent_rows_show_without_accounts_and_save_each_choice_keeping_the_others()
    -> anyhow::Result<()> {
        let home = tempfile::tempdir()?;
        let (state, mut section) = section_in(&home);
        usage_display::save_sidebar_windows_in(&state, WeekWithFiveHour)?;
        section.follow_saved();
        assert_eq!(
            section.rows(),
            [UsageRow::AgentRows(Detailed), UsageRow::SubagentMark(Orbit)]
        );
        let mut saved = Vec::new();
        for forward in [true, true, false] {
            section.cycle(0, forward)?;
            section.cycle(1, forward)?;
            let choices = usage_display::read_choices(&state);
            saved.push((choices.agent_rows, choices.subagent_mark));
        }

        assert_eq!(
            saved,
            [(Compact, Trail), (Detailed, Orbit), (Compact, Trail)]
        );
        assert_eq!(
            section.rows(),
            [UsageRow::AgentRows(Compact), UsageRow::SubagentMark(Trail)]
        );
        assert_eq!(
            usage_display::read_choices(&state).sidebar_windows,
            WeekWithFiveHour
        );
        Ok(())
    }
}
